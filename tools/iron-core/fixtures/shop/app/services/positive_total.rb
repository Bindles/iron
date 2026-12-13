def positive_total(nums)
  total = 0
  nums.each do |n|
    if n > 0
      total += n
    end
  end
  total
end
